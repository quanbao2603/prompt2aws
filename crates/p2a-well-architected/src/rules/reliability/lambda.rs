//! Lambda failure-handling reliability rule (`REL-LAMBDA-FAILURE-001`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{Edge, Node};
use serde_json::Value;

use crate::autofix::{serverless_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_async_trigger_source, is_lambda, is_stream_or_queue_source, is_sync_caller, meta_bool,
    meta_str, rule_def, SingleElementFinding,
};
use crate::rules::reliability::{check_meta_configured, edge_mentions_dlq, value_is_configured};
use crate::rules::{
    AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LambdaInvocationMode {
    Sync,
    Async { explicit: bool },
    EventSourceMapping,
    Unknown,
}

fn edge_mentions_on_failure(edge: &Edge) -> bool {
    let lbl = edge
        .label
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    lbl.contains("on_failure") || lbl.contains("on-failure") || lbl.contains("failure destination")
}

fn detect_lambda_invocation_mode(
    node: &Node,
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    catalog: &CatalogRegistry,
) -> LambdaInvocationMode {
    if let Some(raw) = meta_str(
        &node.metadata,
        &["invocation_type", "invocation_mode", "trigger_mode"],
    ) {
        let norm = raw.trim().to_ascii_lowercase();
        return match norm.as_str() {
            "sync" | "synchronous" => LambdaInvocationMode::Sync,
            "async" | "asynchronous" => LambdaInvocationMode::Async { explicit: true },
            "sqs" | "event_source_mapping" | "esm" | "stream" | "kinesis" | "dynamodb_stream" => {
                LambdaInvocationMode::EventSourceMapping
            }
            _ => LambdaInvocationMode::Unknown,
        };
    }
    if node.metadata.contains_key("event_source_mapping")
        || meta_bool(&node.metadata, &["sqs_event_source"]).unwrap_or(false)
    {
        return LambdaInvocationMode::EventSourceMapping;
    }

    let mut has_sync = false;
    let mut has_async = false;
    let mut has_esm = false;
    for edge in edges.iter().filter(|e| e.to == node.id) {
        if let Some(src) = nodes_by_id.get(edge.from.as_str()) {
            if is_stream_or_queue_source(src, catalog) {
                has_esm = true;
            } else if is_async_trigger_source(src, catalog) {
                has_async = true;
            } else if is_sync_caller(src, catalog) {
                has_sync = true;
            }
        }
    }
    match (has_sync, has_async, has_esm) {
        (true, false, false) => LambdaInvocationMode::Sync,
        (false, true, false) => LambdaInvocationMode::Async { explicit: false },
        (false, false, true) => LambdaInvocationMode::EventSourceMapping,
        _ => LambdaInvocationMode::Unknown,
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct LambdaFailureHandlingRule;

impl WellArchitectedRule for LambdaFailureHandlingRule {
    fn id(&self) -> &'static str {
        "REL-LAMBDA-FAILURE-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Asynchronous Lambda functions should configure a DLQ or On-Failure Destination",
            "Flags asynchronous Lambda functions missing both dead-letter queue and on-failure destination; checks sync and SQS/stream event-source mappings separately; missing invocation evidence yields Unknown.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_lambda(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node
            .is_some_and(|n| serverless_fixes::can_fix_lambda_failure(ctx.doc, ctx.finding, n))
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(serverless_fixes::fix_lambda_failure_handling(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let nodes_by_id: BTreeMap<&str, &Node> = page
                .topology
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), n))
                .collect();
            let edges = &page.topology.edges;

            for n in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_lambda(n, ctx.catalog))
            {
                match detect_lambda_invocation_mode(n, edges, &nodes_by_id, ctx.catalog) {
                    LambdaInvocationMode::Sync => {}
                    LambdaInvocationMode::EventSourceMapping => {
                        evaluate_esm(self.id(), self.pillar(), n, edges, &nodes_by_id, ctx, out);
                    }
                    LambdaInvocationMode::Async { explicit } => {
                        evaluate_async(
                            &AsyncLambdaEval {
                                rule_id: self.id(),
                                pillar: self.pillar(),
                                node: n,
                                explicit,
                            },
                            edges,
                            &nodes_by_id,
                            ctx,
                            out,
                        );
                    }
                    LambdaInvocationMode::Unknown => {
                        let has_failure_edge = edges.iter().any(|e| {
                            e.from == n.id
                                && (edge_mentions_dlq(
                                    e,
                                    nodes_by_id.get(e.to.as_str()).copied(),
                                    ctx.catalog,
                                ) || edge_mentions_on_failure(e))
                        });
                        let has_failure_meta = check_meta_configured(
                            &n.metadata,
                            &[
                                "dlq_arn",
                                "dead_letter_target_arn",
                                "dead_letter_config",
                                "dlq_target",
                                "has_dlq",
                                "dlq_configured",
                                "on_failure_destination",
                                "destination_on_failure",
                                "failure_destination",
                                "failure_destination_arn",
                            ],
                        ) == Some(true);
                        if !(has_failure_edge || has_failure_meta) {
                            out.push(
                                SingleElementFinding {
                                    rule_id: self.id(),
                                    pillar: self.pillar(),
                                    severity: FindingSeverity::Unknown,
                                    status: FindingStatus::Unknown,
                                    confidence: Confidence::Low,
                                    element_id: &n.id,
                                    title: format!(
                                        "Lambda '{}' invocation mode and failure handling are unknown",
                                        n.label
                                    ),
                                    rationale: "Missing invocation_type/trigger evidence is never treated as a definite Fail or silent Pass.",
                                    field: "metadata.invocation_type",
                                    observed: "<missing>".to_string(),
                                    expected: "explicit invocation_type (sync | async | sqs) and failure handling",
                                    remediation_step: "Specify metadata.invocation_type (sync, async, or sqs) and failure destination if async.",
                                    iac_hint: None,
                                }
                                .build(ctx.topology_fingerprint),
                            );
                        }
                    }
                }
            }
        }
    }
}

fn evaluate_esm(
    rule_id: &'static str,
    pillar: Pillar,
    n: &Node,
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    ctx: &RuleEvalContext<'_>,
    out: &mut Vec<ReviewFinding>,
) {
    let esm_dest = check_meta_configured(
        &n.metadata,
        &[
            "on_failure_destination",
            "destination_on_failure",
            "event_source_mapping_on_failure",
            "sqs_redrive_policy",
            "redrive_policy",
        ],
    );
    let sqs_has_redrive = edges
        .iter()
        .filter(|e| e.to == n.id)
        .filter_map(|e| nodes_by_id.get(e.from.as_str()).copied())
        .filter(|src| is_stream_or_queue_source(src, ctx.catalog))
        .find_map(|q| {
            check_meta_configured(
                &q.metadata,
                &[
                    "redrive_policy",
                    "dlq_arn",
                    "dead_letter_target_arn",
                    "has_dlq",
                ],
            )
        });
    let has_failure_edge = edges.iter().any(|e| {
        e.from == n.id
            && (edge_mentions_dlq(e, nodes_by_id.get(e.to.as_str()).copied(), ctx.catalog)
                || edge_mentions_on_failure(e))
    });
    let effective = match (esm_dest, sqs_has_redrive) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), _) | (_, Some(false)) => Some(false),
        _ if has_failure_edge => Some(true),
        _ => None,
    };
    match effective {
        Some(true) => {}
        Some(false) => out.push(
            SingleElementFinding {
                rule_id,
                pillar,
                severity: FindingSeverity::Medium,
                status: FindingStatus::Open,
                confidence: Confidence::High,
                element_id: &n.id,
                title: format!(
                    "Lambda '{}' event-source mapping lacks queue redrive/failure destination",
                    n.label
                ),
                rationale: "SQS/stream event-source mappings rely on queue redrive_policy (DLQ) or ESM on-failure destination rather than Lambda async dead_letter_config.",
                field: "metadata.redrive_policy",
                observed: "disabled/absent".to_string(),
                expected: "SQS redrive_policy or ESM on_failure_destination",
                remediation_step: "Configure SQS redrive_policy to an existing DLQ or ESM on_failure_destination.",
                iac_hint: Some("redrive_policy on aws_sqs_queue or destination_config on aws_lambda_event_source_mapping"),
            }
            .build(ctx.topology_fingerprint),
        ),
        None => out.push(
            SingleElementFinding {
                rule_id,
                pillar,
                severity: FindingSeverity::Unknown,
                status: FindingStatus::Unknown,
                confidence: Confidence::Low,
                element_id: &n.id,
                title: format!(
                    "Event-source mapping failure handling for '{}' is unknown",
                    n.label
                ),
                rationale: "SQS/stream event-source mapping lacks redrive_policy or ESM on_failure_destination metadata.",
                field: "metadata.redrive_policy",
                observed: "<missing>".to_string(),
                expected: "SQS redrive_policy or ESM failure destination",
                remediation_step: "Record redrive_policy on the source queue or on_failure_destination on the event-source mapping.",
                iac_hint: None,
            }
            .build(ctx.topology_fingerprint),
        ),
    }
}

struct AsyncLambdaEval<'a> {
    rule_id: &'static str,
    pillar: Pillar,
    node: &'a Node,
    explicit: bool,
}

fn evaluate_async(
    eval: &AsyncLambdaEval<'_>,
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    ctx: &RuleEvalContext<'_>,
    out: &mut Vec<ReviewFinding>,
) {
    let AsyncLambdaEval {
        rule_id,
        pillar,
        node: n,
        explicit,
    } = *eval;
    let dlq_meta = check_meta_configured(
        &n.metadata,
        &[
            "dlq_arn",
            "dead_letter_target_arn",
            "dead_letter_config",
            "dlq_target",
            "has_dlq",
            "dlq_configured",
        ],
    )
    .unwrap_or(false);
    let on_fail_meta = check_meta_configured(
        &n.metadata,
        &[
            "on_failure_destination",
            "destination_on_failure",
            "failure_destination",
            "failure_destination_arn",
        ],
    )
    .or_else(|| {
        n.metadata
            .get("event_invoke_config")
            .and_then(Value::as_object)
            .and_then(|m| m.get("on_failure"))
            .and_then(value_is_configured)
    })
    .unwrap_or(false);
    let edge_dlq = edges.iter().any(|e| {
        e.from == n.id && edge_mentions_dlq(e, nodes_by_id.get(e.to.as_str()).copied(), ctx.catalog)
    });
    let edge_on_fail = edges
        .iter()
        .any(|e| e.from == n.id && edge_mentions_on_failure(e));

    if !(dlq_meta || on_fail_meta || edge_dlq || edge_on_fail) {
        let conf = if explicit {
            Confidence::High
        } else {
            Confidence::Medium
        };
        out.push(
            SingleElementFinding {
                rule_id,
                pillar,
                severity: FindingSeverity::Medium,
                status: FindingStatus::Open,
                confidence: conf,
                element_id: &n.id,
                title: format!(
                    "Async Lambda '{}' has neither DLQ nor On-Failure Destination",
                    n.label
                ),
                rationale: "Asynchronous Lambda invocations discard failed events after retries unless either a DLQ or an On-Failure Destination is configured.",
                field: "metadata.on_failure_destination / metadata.dlq_arn",
                observed: "dlq=absent, on_failure_destination=absent".to_string(),
                expected: "configured DLQ (SQS/SNS) or Lambda On-Failure Destination",
                remediation_step: "Connect an existing failure destination or DLQ (previewable when a target destination/DLQ is selected).",
                iac_hint: Some("aws_lambda_function_event_invoke_config destination_config.on_failure"),
            }
            .build(ctx.topology_fingerprint),
        );
    }
}
