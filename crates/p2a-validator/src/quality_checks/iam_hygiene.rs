use std::collections::HashSet;

use p2a_schema::{Edge, Node, NodeKind, ValidationIssue, ValidationReport};

use crate::best_practices::{has_ascii_token, has_logs_keyword, node_lower_fields};
use crate::codes::validator_codes;
use crate::context::PageContext;

/// Layer 4 (AWS): Enforces IAM diagram hygiene across AWS-active pages without blocking valid renders:
/// - `VALIDATOR_BP_PLURAL_IAM_SINGLE_TARGET`: plural `IAM Roles` wired to only 1 compute node.
/// - `VALIDATOR_BP_SINGULAR_IAM_MULTI_COMPUTE`: singular `IAM Role` / `Execution Role` shared across >= 2 compute nodes.
/// - `VALIDATOR_BP_IAM_DIRECT_TO_TARGET_SERVICE`: IAM node wired directly to downstream data/API target services.
pub(crate) fn validate_iam_hygiene(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    check_plural_iam_single_target(ctx, page_path, report);
    check_singular_iam_multi_compute(ctx, page_path, report);
    check_iam_direct_to_target_service(ctx, page_path, report);
}

fn is_iam_node(node: &Node) -> bool {
    let (label, sub, slug, entry_id) = node_lower_fields(node);
    if slug.contains("identity-center")
        || entry_id.contains("identity-center")
        || label.contains("identity center")
    {
        return false;
    }
    has_ascii_token(&label, &["iam"])
        || label.contains("iam role")
        || label.contains("execution role")
        || sub.contains("execution role")
        || slug.contains("iam")
        || slug.contains("identity-and-access-management")
        || entry_id.contains("iam")
        || entry_id.contains("identity-and-access-management")
}

fn is_compute_service_node(node: &Node) -> bool {
    if node.kind != NodeKind::Service || is_iam_node(node) {
        return false;
    }
    let (label, _, slug, entry_id) = node_lower_fields(node);
    if node.catalog_ref.is_some() {
        if slug.contains("auto-scaling") || entry_id.contains("auto-scaling") {
            return false;
        }
        return has_ascii_token(&slug, &["lambda", "ecs", "ec2", "fargate"])
            || slug.contains("elastic-container-service")
            || has_ascii_token(&entry_id, &["lambda", "ecs", "ec2", "fargate"])
            || entry_id.contains("elastic-container-service");
    }
    if has_logs_keyword(&label) || label.contains("alarm") {
        return false;
    }
    has_ascii_token(&label, &["lambda", "ecs", "ec2", "fargate"])
        || label.contains("elastic container service")
}

fn collect_compute_ids<'a>(ctx: &'a PageContext<'a>) -> HashSet<&'a str> {
    ctx.page
        .topology
        .nodes
        .iter()
        .filter(|n| is_compute_service_node(n))
        .map(|n| n.id.as_str())
        .collect()
}

fn collect_touched_compute<'a>(
    ctx: &'a PageContext<'a>,
    iam_node_id: &str,
    compute_ids: &HashSet<&'a str>,
) -> HashSet<&'a str> {
    let mut touched = HashSet::new();
    for edge in &ctx.page.topology.edges {
        if edge.from == iam_node_id && compute_ids.contains(edge.to.as_str()) {
            touched.insert(edge.to.as_str());
        } else if edge.to == iam_node_id && compute_ids.contains(edge.from.as_str()) {
            touched.insert(edge.from.as_str());
        }
    }
    touched
}

fn check_plural_iam_single_target(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let compute_ids = collect_compute_ids(ctx);
    if compute_ids.len() < 2 {
        return;
    }

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if !is_iam_node(node) || !node.label.to_ascii_lowercase().contains("roles") {
            continue;
        }
        let touched_compute = collect_touched_compute(ctx, &node.id, &compute_ids);
        if touched_compute.len() == 1 {
            if let Some(&only_target) = touched_compute.iter().next() {
                report.push(ValidationIssue::warning(
                    validator_codes::BP_PLURAL_IAM_SINGLE_TARGET,
                    format!("{page_path}.topology.nodes[{idx}]"),
                    format!(
                        "IAM node '{}' ('{}') has a plural label but connects to only 1 compute node ('{}') while {} compute nodes exist on this page; connect all workloads using these roles or split into per-service least-privilege roles",
                        node.id,
                        node.label,
                        only_target,
                        compute_ids.len()
                    ),
                ));
            }
        }
    }
}

fn check_singular_iam_multi_compute(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let compute_ids = collect_compute_ids(ctx);
    if compute_ids.len() < 2 {
        return;
    }

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if !is_iam_node(node) {
            continue;
        }
        let (label, sub, slug, entry_id) = node_lower_fields(node);
        let is_plural =
            label.contains("roles") || label.contains("policies") || sub.contains("roles");
        let has_singular_role = !is_plural
            && (has_ascii_token(&label, &["role", "policy"])
                || label.contains("execution role")
                || has_ascii_token(&sub, &["role", "policy"])
                || slug.contains("management-role")
                || entry_id.contains("management-role"));
        if !has_singular_role {
            continue;
        }

        let touched_compute = collect_touched_compute(ctx, &node.id, &compute_ids);
        if touched_compute.len() >= 2 {
            report.push(ValidationIssue::warning(
                validator_codes::BP_SINGULAR_IAM_MULTI_COMPUTE,
                format!("{page_path}.topology.nodes[{idx}]"),
                format!(
                    "IAM node '{}' ('{}') uses a singular role label while connecting to {} distinct compute workloads; rename to a plural label (e.g., 'IAM Roles') or split into per-workload least-privilege roles",
                    node.id,
                    node.label,
                    touched_compute.len()
                ),
            ));
        }
    }
}

fn is_downstream_non_principal_target(node: &Node) -> bool {
    if is_iam_node(node)
        || is_compute_service_node(node)
        || !matches!(node.kind, NodeKind::Service | NodeKind::Database)
    {
        return false;
    }
    let (label, sub, slug, entry_id) = node_lower_fields(node);
    if slug.contains("eventbridge")
        || entry_id.contains("eventbridge")
        || label.contains("eventbridge")
        || sub.contains("eventbridge")
    {
        return false;
    }

    const DOWNSTREAM_SUBSTRS: &[&str] = &[
        "bedrock",
        "systems-manager",
        "parameter store",
        "secrets-manager",
        "secrets manager",
        "cloudwatch",
        "alarm",
        "simple-storage-service",
        "dynamodb",
        "simple-queue-service",
        "simple-notification-service",
        "key-management-service",
        "amazon-rds",
        "aurora",
        "elasticache",
        "documentdb",
        "neptune",
        "redshift",
        "opensearch",
        "elasticsearch",
        "elastic-container-registry",
        "athena",
        "kinesis",
        "rekognition",
        "comprehend",
        "textract",
        "polly",
        "transcribe",
        "translate",
    ];
    const DOWNSTREAM_TOKENS: &[&str] = &[
        "ssm", "s3", "sqs", "sns", "kms", "rds", "ecr", "efs", "ebs", "ses",
    ];

    [&label, &sub, &slug, &entry_id].iter().any(|field| {
        DOWNSTREAM_SUBSTRS.iter().any(|pat| field.contains(pat))
            || has_ascii_token(field, DOWNSTREAM_TOKENS)
            || has_logs_keyword(field)
    })
}

fn edge_has_iam_action_syntax(edge: &Edge) -> bool {
    let Some(label) = edge.label.as_deref() else {
        return false;
    };
    label
        .split(|c: char| {
            matches!(
                c,
                ' ' | '\t' | '\n' | '\r' | ',' | ';' | '/' | '(' | ')' | '[' | ']'
            )
        })
        .any(|tok| {
            let trimmed = tok.trim_matches(|c: char| matches!(c, '\'' | '"' | '.'));
            let Some((svc, act)) = trimmed.split_once(':') else {
                return false;
            };
            if !(2..=24).contains(&svc.len())
                || matches!(svc, "http" | "https" | "arn" | "sha256" | "tls" | "ssl")
            {
                return false;
            }
            let svc_valid = svc.bytes().enumerate().all(|(i, b)| {
                if i == 0 {
                    b.is_ascii_lowercase()
                } else {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'
                }
            });
            let act_valid = act.len() >= 3
                && act.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
                && act.bytes().all(|b| b.is_ascii_alphanumeric());
            svc_valid && act_valid
        })
}

fn check_iam_direct_to_target_service(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (idx, edge) in ctx.page.topology.edges.iter().enumerate() {
        let (Some(src), Some(dst)) = (
            ctx.nodes.get(edge.from.as_str()),
            ctx.nodes.get(edge.to.as_str()),
        ) else {
            continue;
        };
        let (iam_node, other_node) = match (is_iam_node(src), is_iam_node(dst)) {
            (true, false) => (src, dst),
            (false, true) => (dst, src),
            _ => continue,
        };
        if is_iam_node(other_node)
            || is_compute_service_node(other_node)
            || !matches!(other_node.kind, NodeKind::Service | NodeKind::Database)
        {
            continue;
        }
        if is_downstream_non_principal_target(other_node) || edge_has_iam_action_syntax(edge) {
            report.push(ValidationIssue::warning(
                validator_codes::BP_IAM_DIRECT_TO_TARGET_SERVICE,
                format!("{page_path}.topology.edges[{idx}]"),
                format!(
                    "edge '{}' connects IAM node '{}' directly to downstream target service '{}' ('{}'); attach IAM roles only to compute/principal workloads and document IAM permissions in runtime edge.description instead",
                    edge.id, iam_node.id, other_node.id, other_node.label
                ),
            ));
        }
    }
}
